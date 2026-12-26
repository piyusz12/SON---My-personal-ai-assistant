using System.Windows;
using System.Windows.Controls;
using SON.Desktop.ViewModels;

namespace SON.Desktop.Views
{
    public partial class LiveComputerView : UserControl
    {
        public LiveComputerView()
        {
            InitializeComponent();
            Loaded += OnLoaded;
        }

        private async void OnLoaded(object sender, RoutedEventArgs e)
        {
            if (DataContext is LiveComputerViewModel vm)
            {
                await vm.LoadAsync();
            }
        }
    }
}
